// Writes reference object streams with Jolt, and reads files written by luna and writes them back.
//   osprobe write <dir>                 writes <name>.tof / <name>.bof for every reference object
//   osprobe rewrite <kind> <in> <out>   reads <in> as <kind> and writes it as text to <out>
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/ObjectStream/ObjectStreamIn.h>
#include <Jolt/ObjectStream/ObjectStreamOut.h>
#include <Jolt/ObjectStream/SerializableObject.h>
#include <Jolt/ObjectStream/TypeDeclarations.h>
#include <Jolt/Physics/Collision/PhysicsMaterialSimple.h>
#include <Jolt/Physics/Collision/GroupFilterTable.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/TaperedCapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/CylinderShape.h>
#include <Jolt/Physics/Collision/Shape/TaperedCylinderShape.h>
#include <Jolt/Physics/Collision/Shape/TriangleShape.h>
#include <Jolt/Physics/Collision/Shape/ConvexHullShape.h>
#include <Jolt/Physics/Collision/Shape/PlaneShape.h>
#include <Jolt/Physics/Collision/Shape/EmptyShape.h>
#include <Jolt/Physics/Collision/Shape/MeshShape.h>
#include <Jolt/Physics/Collision/Shape/HeightFieldShape.h>
#include <Jolt/Physics/Collision/Shape/RotatedTranslatedShape.h>
#include <Jolt/Physics/Collision/Shape/ScaledShape.h>
#include <Jolt/Physics/Collision/Shape/OffsetCenterOfMassShape.h>
#include <Jolt/Physics/Collision/Shape/StaticCompoundShape.h>
#include <Jolt/Physics/Collision/Shape/MutableCompoundShape.h>
#include <Jolt/Physics/Constraints/PointConstraint.h>
#include <Jolt/Physics/Constraints/DistanceConstraint.h>
#include <Jolt/Physics/Constraints/FixedConstraint.h>
#include <Jolt/Physics/Constraints/HingeConstraint.h>
#include <Jolt/Physics/Constraints/SliderConstraint.h>
#include <Jolt/Physics/Constraints/ConeConstraint.h>
#include <Jolt/Physics/Constraints/SwingTwistConstraint.h>
#include <Jolt/Physics/Constraints/SixDOFConstraint.h>
#include <Jolt/Physics/Constraints/PathConstraint.h>
#include <Jolt/Physics/Constraints/PathConstraintPathHermite.h>
#include <Jolt/Physics/Constraints/GearConstraint.h>
#include <Jolt/Physics/Constraints/RackAndPinionConstraint.h>
#include <Jolt/Physics/Constraints/PulleyConstraint.h>
#include <Jolt/Physics/SoftBody/SoftBodyCreationSettings.h>
#include <Jolt/Physics/PhysicsScene.h>
#include <Jolt/Physics/Ragdoll/Ragdoll.h>
#include <Jolt/Physics/Vehicle/VehicleConstraint.h>
#include <Jolt/Physics/Vehicle/WheeledVehicleController.h>
#include <Jolt/Physics/Vehicle/MotorcycleController.h>
#include <Jolt/Physics/Vehicle/TrackedVehicleController.h>
#include <Jolt/Skeleton/SkeletalAnimation.h>
#include <Jolt/Physics/Hair/HairSettings.h>
#include <Jolt/Physics/Hair/RegisterHair.h>
#include <cstring>
#include <cstdio>
#include <fstream>
#include <cfloat>

using namespace JPH;

// The test classes of Jolt's ObjectStream unit test.
enum TestEnum { A, B, C };

class TestSerializableBase : public RefTarget<TestSerializableBase>
{
	JPH_DECLARE_SERIALIZABLE_VIRTUAL_BASE(JPH_NO_EXPORT, TestSerializableBase)
public:
	virtual ~TestSerializableBase() = default;
	uint8 mUInt8 = 0; uint16 mUInt16 = 0; int mInt = 0; uint32 mUInt32 = 0; uint64 mUInt64 = 0;
	float mFloat = 0; double mDouble = 0; bool mBool = false;
	Float3 mFloat3 = { }; Float4 mFloat4 = { }; Double3 mDouble3 = { };
	Quat mQuat = Quat::sIdentity(); Vec3 mVec3 = Vec3::sZero(); DVec3 mDVec3 = DVec3::sZero();
	Vec4 mVec4 = Vec4::sZero(); UVec4 mUVec4 = UVec4::sZero(); Mat44 mMat44 = Mat44::sIdentity();
	DMat44 mDMat44 = DMat44::sIdentity(); JPH::String mString;
};

class TestSerializableBase2
{
	JPH_DECLARE_SERIALIZABLE_VIRTUAL_BASE(JPH_NO_EXPORT, TestSerializableBase2)
public:
	virtual ~TestSerializableBase2() = default;
	uint32 mBase2 = 0;
};

class TestSerializable : public TestSerializableBase, public TestSerializableBase2
{
	JPH_DECLARE_SERIALIZABLE_VIRTUAL(JPH_NO_EXPORT, TestSerializable)
public:
	TestEnum mEnum = A;
	Array<int> mIntVector;
	StaticArray<bool, 10> mBoolVector;
	float mFloatVector[3] = { 0, 0, 0 };
	Array<float> mArrayOfVector[3];
	Array<Array<int>> mVectorOfVector;
	TestSerializable *mPointer = nullptr;
	Ref<TestSerializable> mReference;
	RefConst<TestSerializable> mReferenceConst;
};

JPH_IMPLEMENT_SERIALIZABLE_VIRTUAL(TestSerializableBase)
{
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mUInt8)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mUInt16)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mInt)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mUInt32)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mUInt64)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mFloat)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mDouble)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mBool)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mFloat3)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mFloat4)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mDouble3)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mQuat)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mVec3)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mDVec3)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mVec4)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mUVec4)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mMat44)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mDMat44)
	JPH_ADD_ATTRIBUTE(TestSerializableBase, mString)
}

JPH_IMPLEMENT_SERIALIZABLE_VIRTUAL(TestSerializableBase2)
{
	JPH_ADD_ATTRIBUTE(TestSerializableBase2, mBase2)
}

JPH_IMPLEMENT_SERIALIZABLE_VIRTUAL(TestSerializable)
{
	JPH_ADD_BASE_CLASS(TestSerializable, TestSerializableBase)
	JPH_ADD_BASE_CLASS(TestSerializable, TestSerializableBase2)
	JPH_ADD_ENUM_ATTRIBUTE(TestSerializable, mEnum)
	JPH_ADD_ATTRIBUTE(TestSerializable, mIntVector)
	JPH_ADD_ATTRIBUTE(TestSerializable, mBoolVector)
	JPH_ADD_ATTRIBUTE(TestSerializable, mFloatVector)
	JPH_ADD_ATTRIBUTE(TestSerializable, mArrayOfVector)
	JPH_ADD_ATTRIBUTE(TestSerializable, mVectorOfVector)
	JPH_ADD_ATTRIBUTE(TestSerializable, mPointer)
	JPH_ADD_ATTRIBUTE(TestSerializable, mReference)
	JPH_ADD_ATTRIBUTE(TestSerializable, mReferenceConst)
}

static TestSerializable *CreateTestObject()
{
	TestSerializable *test = new TestSerializable();
	test->mUInt8 = 0xff;
	test->mUInt16 = 0xffff;
	test->mInt = -1;
	test->mUInt32 = 0xf1f2f3f4;
	test->mUInt64 = 0xf5f6f7f8f9fafbfc;
	test->mFloat = 0.12345f;
	test->mDouble = DBL_EPSILON;
	test->mBool = true;
	test->mFloat3 = Float3(9, 10, 11);
	test->mFloat4 = Float4(11, 9, 10, 12);
	test->mDouble3 = Double3(10, 11, 12);
	test->mVec3 = Vec3(6, 7, 8);
	test->mDVec3 = DVec3(7, 8, 9);
	test->mVec4 = Vec4(9, 10, 11, 12);
	test->mUVec4 = UVec4(12, 11, 9, 10);
	test->mQuat = Quat::sRotation(Vec3::sAxisX(), 0.1234f);
	test->mMat44 = Mat44::sRotationTranslation(Quat::sRotation(Vec3::sAxisY(), 0.4567f), Vec3(13, 14, 15));
	test->mDMat44 = DMat44::sRotationTranslation(Quat::sRotation(Vec3::sAxisY(), 0.789f), DVec3(20, 21, 22));
	test->mString = "\"test string\"";
	test->mEnum = B;
	test->mIntVector = { 1, 2, 3, 4, 5 };
	test->mBoolVector.push_back(true);
	test->mBoolVector.push_back(false);
	test->mBoolVector.push_back(true);
	test->mFloatVector[0] = 1.0f;
	test->mFloatVector[1] = 2.0f;
	test->mFloatVector[2] = 3.0f;
	test->mArrayOfVector[0] = { 1, 2, 3 };
	test->mArrayOfVector[1] = { 4, 5 };
	test->mArrayOfVector[2] = { 6, 7, 8, 9 };
	test->mVectorOfVector = { { 10, 11 }, { 12, 13, 14 }, { 15, 16, 17, 18 }};
	test->mBase2 = 0x9876;
	TestSerializable *test2 = new TestSerializable();
	test2->mFloat = 4.5f;
	test->mPointer = test2;
	test->mReference = test2;
	test->mReferenceConst = test2;
	return test;
}

template <class T>
static void sWrite(const char *inDir, const char *inName, const T &inObject)
{
	for (int b = 0; b < 2; ++b)
	{
		String file = String(inDir) + "/" + inName + (b? ".bof" : ".tof");
		if (!ObjectStreamOut::sWriteObject(file.c_str(), b? ObjectStream::EStreamType::Binary : ObjectStream::EStreamType::Text, inObject))
		{
			fprintf(stderr, "failed to write %s\n", file.c_str());
			exit(1);
		}
	}
}

static Ref<PhysicsMaterial> sMat1 = nullptr, sMat2 = nullptr;

// Every kind of shape settings, as children of one static compound (the sphere twice).
static Ref<StaticCompoundShapeSettings> sShapes()
{
	Ref<SphereShapeSettings> sphere = new SphereShapeSettings(0.5f, sMat1);
	sphere->mDensity = 1234.5f;
	sphere->mUserData = 0x123456789abcdefULL;
	Ref<BoxShapeSettings> box = new BoxShapeSettings(Vec3(1, 2, 3), 0.05f, sMat2);
	Ref<CapsuleShapeSettings> capsule = new CapsuleShapeSettings(0.75f, 0.25f, sMat1);
	Ref<TaperedCapsuleShapeSettings> tapered_capsule = new TaperedCapsuleShapeSettings(0.6f, 0.3f, 0.2f);
	Ref<CylinderShapeSettings> cylinder = new CylinderShapeSettings(0.8f, 0.4f, 0.02f);
	Ref<TaperedCylinderShapeSettings> tapered_cylinder = new TaperedCylinderShapeSettings(0.7f, 0.3f, 0.5f, 0.01f);
	Ref<TriangleShapeSettings> triangle = new TriangleShapeSettings(Vec3(0, 0, 0), Vec3(1, 0, 0), Vec3(0, 1, 0), 0.01f);
	Array<Vec3> points;
	for (int i = 0; i < 8; ++i)
		points.push_back(Vec3(i & 1? 1.1f : -1.1f, i & 2? 0.9f : -0.9f, i & 4? 0.7f : -0.7f));
	Ref<ConvexHullShapeSettings> hull = new ConvexHullShapeSettings(points, 0.03f);
	hull->mHullTolerance = 1.0e-4f;
	Ref<PlaneShapeSettings> plane = new PlaneShapeSettings(Plane(Vec3(0, 1, 1).Normalized(), -2.0f), sMat2, 50.0f);
	Ref<EmptyShapeSettings> empty = new EmptyShapeSettings(Vec3(1, 2, 3));
	Ref<MeshShapeSettings> mesh = new MeshShapeSettings();
	mesh->mTriangleVertices = { Float3(0, 0, 0), Float3(1, 0, 0), Float3(1, 0, 1), Float3(0, 0, 1) };
	mesh->mIndexedTriangles = { IndexedTriangle(0, 1, 2, 0, 7), IndexedTriangle(0, 2, 3, 1, 8) };
	mesh->mMaterials = { sMat1, sMat2 };
	mesh->mMaxTrianglesPerLeaf = 4;
	mesh->mActiveEdgeCosThresholdAngle = 0.9f;
	mesh->mPerTriangleUserData = true;
	mesh->mBuildQuality = MeshShapeSettings::EBuildQuality::FavorBuildSpeed;
	Ref<HeightFieldShapeSettings> height_field = new HeightFieldShapeSettings();
	for (int i = 0; i < 16; ++i)
		height_field->mHeightSamples.push_back(0.25f * float(i % 5));
	height_field->mOffset = Vec3(-2, 0, -2);
	height_field->mScale = Vec3(1, 0.5f, 1);
	height_field->mMinHeightValue = -1.0f;
	height_field->mMaxHeightValue = 5.0f;
	height_field->mMaterialsCapacity = 4;
	height_field->mSampleCount = 4;
	height_field->mBlockSize = 2;
	height_field->mBitsPerSample = 6;
	height_field->mMaterialIndices = { 0, 1, 0, 1, 0, 1, 0, 1, 0 };
	height_field->mMaterials = { sMat1, nullptr };
	height_field->mActiveEdgeCosThresholdAngle = 0.8f;
	Ref<RotatedTranslatedShapeSettings> rotated = new RotatedTranslatedShapeSettings(Vec3(0.5f, 0, 0), Quat::sRotation(Vec3::sAxisZ(), 0.3f), box);
	Ref<ScaledShapeSettings> scaled = new ScaledShapeSettings(capsule, Vec3(2, 2, 2));
	Ref<OffsetCenterOfMassShapeSettings> offset = new OffsetCenterOfMassShapeSettings(Vec3(0.1f, 0.2f, 0.3f), sphere);
	Ref<MutableCompoundShapeSettings> mutable_compound = new MutableCompoundShapeSettings();
	mutable_compound->AddShape(Vec3(1, 0, 0), Quat::sIdentity(), sphere, 3);
	mutable_compound->AddShape(Vec3(-1, 0, 0), Quat::sRotation(Vec3::sAxisX(), 1.0f), box, 4);

	Ref<StaticCompoundShapeSettings> root = new StaticCompoundShapeSettings();
	root->mUserData = 42;
	const ShapeSettings *children[] = { sphere, box, capsule, tapered_capsule, cylinder, tapered_cylinder, triangle, hull, plane, empty, mesh, height_field, rotated, scaled, offset, mutable_compound, sphere };
	for (int i = 0; i < int(std::size(children)); ++i)
		root->AddShape(Vec3(float(i), 0.5f * i, -0.25f * i), Quat::sRotation(Vec3(1, 1, 0).Normalized(), 0.1f * i), children[i], 100 + i);
	return root;
}

static void sCommon(ConstraintSettings &s, int i)
{
	s.mEnabled = i % 2 == 0;
	s.mDrawConstraintSize = 0.3f + 0.01f * i;
	s.mConstraintPriority = 7 + i;
	s.mNumVelocityStepsOverride = 3;
	s.mNumPositionStepsOverride = 4;
	s.mUserData = 99 + i;
}

static MotorSettings sMotor(int i)
{
	MotorSettings m(ESpringMode::StiffnessAndDamping, 100.0f + i, 0.5f, 200.0f + i, 300.0f + i);
	return m;
}

// Every kind of two body constraint, and two soft bodies sharing their settings. No rigid bodies.
static Ref<PhysicsScene> sSettingsScene()
{
	Ref<PhysicsScene> scene = new PhysicsScene();
	int n = 0;
	auto add = [&](TwoBodyConstraintSettings *s) { sCommon(*s, n); scene->AddConstraint(s, n % 3, n == 5? PhysicsScene::cFixedToWorld : n % 3 + 1); ++n; };

	PointConstraintSettings *point = new PointConstraintSettings();
	point->mSpace = EConstraintSpace::LocalToBodyCOM;
	point->mPoint1 = RVec3(1.25, 2.5, 3.75);
	point->mPoint2 = RVec3(4, 5, 1234.56789);
	add(point);

	DistanceConstraintSettings *distance = new DistanceConstraintSettings();
	distance->mPoint1 = RVec3(1, 0, 0);
	distance->mPoint2 = RVec3(0, 1, 0);
	distance->mMinDistance = 0.5f;
	distance->mMaxDistance = 2.0f;
	distance->mLimitsSpringSettings = SpringSettings(ESpringMode::StiffnessAndDamping, 100.0f, 0.5f);
	add(distance);

	FixedConstraintSettings *fixed = new FixedConstraintSettings();
	fixed->mAutoDetectPoint = true;
	fixed->mPoint1 = RVec3(1, 2, 3);
	fixed->mAxisX1 = Vec3(0, 1, 0);
	fixed->mAxisY1 = Vec3(-1, 0, 0);
	fixed->mPoint2 = RVec3(3, 2, 1);
	fixed->mAxisX2 = Vec3(0, 0, 1);
	fixed->mAxisY2 = Vec3(0, 1, 0);
	add(fixed);

	HingeConstraintSettings *hinge = new HingeConstraintSettings();
	hinge->mPoint1 = RVec3(0.5, 0, 0);
	hinge->mHingeAxis1 = Vec3(0, 0, 1);
	hinge->mNormalAxis1 = Vec3(1, 0, 0);
	hinge->mPoint2 = RVec3(0, 0.5, 0);
	hinge->mHingeAxis2 = Vec3(0, 1, 0);
	hinge->mNormalAxis2 = Vec3(0, 0, 1);
	hinge->mLimitsMin = -1.0f;
	hinge->mLimitsMax = 1.5f;
	hinge->mLimitsSpringSettings = SpringSettings(ESpringMode::FrequencyAndDamping, 2.0f, 0.1f);
	hinge->mMaxFrictionTorque = 3.0f;
	hinge->mMotorSettings = sMotor(1);
	add(hinge);

	SliderConstraintSettings *slider = new SliderConstraintSettings();
	slider->mAutoDetectPoint = true;
	slider->mPoint1 = RVec3(1, 1, 1);
	slider->mSliderAxis1 = Vec3(1, 0, 0);
	slider->mNormalAxis1 = Vec3(0, 1, 0);
	slider->mPoint2 = RVec3(2, 2, 2);
	slider->mSliderAxis2 = Vec3(0, 1, 0);
	slider->mNormalAxis2 = Vec3(0, 0, 1);
	slider->mLimitsMin = -2.0f;
	slider->mLimitsMax = 3.0f;
	slider->mLimitsSpringSettings = SpringSettings(ESpringMode::StiffnessAndDamping, 50.0f, 0.25f);
	slider->mMaxFrictionForce = 7.0f;
	slider->mMotorSettings = sMotor(2);
	add(slider);

	ConeConstraintSettings *cone = new ConeConstraintSettings();
	cone->mPoint1 = RVec3(0, 1, 0);
	cone->mTwistAxis1 = Vec3(0, 1, 0);
	cone->mPoint2 = RVec3(0, 2, 0);
	cone->mTwistAxis2 = Vec3(1, 0, 0);
	cone->mHalfConeAngle = 0.7f;
	add(cone);

	SwingTwistConstraintSettings *swing_twist = new SwingTwistConstraintSettings();
	swing_twist->mPosition1 = RVec3(0, 1, 2);
	swing_twist->mTwistAxis1 = Vec3(0, 1, 0);
	swing_twist->mPlaneAxis1 = Vec3(1, 0, 0);
	swing_twist->mPosition2 = RVec3(0, 1, 2.5);
	swing_twist->mTwistAxis2 = Vec3(0, 0, 1);
	swing_twist->mPlaneAxis2 = Vec3(0, 1, 0);
	swing_twist->mSwingType = ESwingType::Pyramid;
	swing_twist->mNormalHalfConeAngle = 0.4f;
	swing_twist->mPlaneHalfConeAngle = 0.6f;
	swing_twist->mTwistMinAngle = -0.2f;
	swing_twist->mTwistMaxAngle = 0.3f;
	swing_twist->mMaxFrictionTorque = 1.5f;
	swing_twist->mSwingMotorSettings = sMotor(3);
	swing_twist->mTwistMotorSettings = sMotor(4);
	add(swing_twist);

	SixDOFConstraintSettings *six_dof = new SixDOFConstraintSettings();
	six_dof->mPosition1 = RVec3(1, 0, 0);
	six_dof->mAxisX1 = Vec3(0, 1, 0);
	six_dof->mAxisY1 = Vec3(-1, 0, 0);
	six_dof->mPosition2 = RVec3(2, 0, 0);
	six_dof->mAxisX2 = Vec3(0, 0, 1);
	six_dof->mAxisY2 = Vec3(0, 1, 0);
	six_dof->mSwingType = ESwingType::Pyramid;
	for (int i = 0; i < 6; ++i)
	{
		six_dof->mMaxFriction[i] = 1.0f + i;
		six_dof->mLimitMin[i] = -0.1f * (i + 1);
		six_dof->mLimitMax[i] = 0.2f * (i + 1);
		six_dof->mMotorSettings[i] = sMotor(10 + i);
	}
	for (int i = 0; i < 3; ++i)
		six_dof->mLimitsSpringSettings[i] = SpringSettings(ESpringMode::FrequencyAndDamping, 1.0f + i, 0.1f * i);
	add(six_dof);

	Ref<PathConstraintPathHermite> path = new PathConstraintPathHermite();
	path->AddPoint(Vec3(0, 0, 0), Vec3(1, 0, 0), Vec3(0, 1, 0));
	path->AddPoint(Vec3(2, 0.5f, 0), Vec3(1, 1, 0), Vec3(0, 1, 0));
	path->AddPoint(Vec3(4, 0, 1), Vec3(1, 0, 1), Vec3(0, 1, 0));
	PathConstraintSettings *path_settings = new PathConstraintSettings();
	path_settings->mPath = path;
	path_settings->mPathPosition = Vec3(0.5f, 1, 1.5f);
	path_settings->mPathRotation = Quat::sRotation(Vec3::sAxisY(), 0.25f);
	path_settings->mPathFraction = 0.75f;
	path_settings->mMaxFrictionForce = 4.0f;
	path_settings->mPositionMotorSettings = sMotor(5);
	path_settings->mRotationConstraintType = EPathRotationConstraintType::ConstrainAroundNormal;
	add(path_settings);

	GearConstraintSettings *gear = new GearConstraintSettings();
	gear->mSpace = EConstraintSpace::LocalToBodyCOM;
	gear->mHingeAxis1 = Vec3(1, 0, 0);
	gear->mHingeAxis2 = Vec3(0, 1, 0);
	gear->mRatio = 2.5f;
	add(gear);

	RackAndPinionConstraintSettings *rack = new RackAndPinionConstraintSettings();
	rack->mHingeAxis = Vec3(0, 0, 1);
	rack->mSliderAxis = Vec3(1, 0, 0);
	rack->mRatio = 0.125f;
	add(rack);

	PulleyConstraintSettings *pulley = new PulleyConstraintSettings();
	pulley->mBodyPoint1 = RVec3(1, 0, 0);
	pulley->mFixedPoint1 = RVec3(1, 5, 0);
	pulley->mBodyPoint2 = RVec3(-1, 0, 0);
	pulley->mFixedPoint2 = RVec3(-1, 5, 0);
	pulley->mRatio = 1.5f;
	pulley->mMinLength = 1.0f;
	pulley->mMaxLength = 9.0f;
	add(pulley);

	Ref<SoftBodySharedSettings> shared = new SoftBodySharedSettings();
	shared->mVertices = { SoftBodySharedSettings::Vertex(Float3(0, 0, 0), Float3(0, 1, 0), 1.0f), SoftBodySharedSettings::Vertex(Float3(1, 0, 0)), SoftBodySharedSettings::Vertex(Float3(0, 1, 0), Float3(0, 0, 0), 0.5f), SoftBodySharedSettings::Vertex(Float3(0, 0, 1), Float3(0, 0, 0), 0.0f) };
	shared->mFaces = { SoftBodySharedSettings::Face(0, 1, 2, 0), SoftBodySharedSettings::Face(0, 2, 3, 1) };
	shared->mEdgeConstraints = { SoftBodySharedSettings::Edge(0, 1, 0.001f), SoftBodySharedSettings::Edge(1, 2) };
	shared->mEdgeConstraints[1].mRestLength = 1.41421354f;
	shared->mDihedralBendConstraints = { SoftBodySharedSettings::DihedralBend(0, 1, 2, 3, 0.01f) };
	shared->mDihedralBendConstraints[0].mInitialAngle = 1.5f;
	shared->mVolumeConstraints = { SoftBodySharedSettings::Volume(0, 1, 2, 3, 0.02f) };
	shared->mVolumeConstraints[0].mSixRestVolume = 1.0f;
	SoftBodySharedSettings::Skinned skinned(3, 0.5f, 0.1f, 0.2f);
	for (int i = 0; i < 4; ++i)
		skinned.mWeights[i] = SoftBodySharedSettings::SkinWeight(i % 2, 0.25f * (i + 1));
	shared->mSkinnedConstraints = { skinned };
	shared->mInvBindMatrices = { SoftBodySharedSettings::InvBind(0, Mat44::sTranslation(Vec3(1, 2, 3))), SoftBodySharedSettings::InvBind(1, Mat44::sRotation(Vec3::sAxisZ(), 0.5f)) };
	shared->mLRAConstraints = { SoftBodySharedSettings::LRA(0, 3, 1.25f) };
	shared->mRodStretchShearConstraints = { SoftBodySharedSettings::RodStretchShear(0, 1, 0.003f), SoftBodySharedSettings::RodStretchShear(1, 2) };
	shared->mRodStretchShearConstraints[0].mLength = 1.0f;
	shared->mRodStretchShearConstraints[0].mInvMass = 2.0f;
	shared->mRodStretchShearConstraints[0].mBishop = Quat::sRotation(Vec3::sAxisY(), 0.5f);
	shared->mRodBendTwistConstraints = { SoftBodySharedSettings::RodBendTwist(0, 1, 0.004f) };
	shared->mRodBendTwistConstraints[0].mOmega0 = Quat::sRotation(Vec3::sAxisX(), 0.25f);
	shared->mMaterials = { sMat1, sMat2 };

	Ref<GroupFilterTable> filter = new GroupFilterTable(3);
	filter->DisableCollision(0, 2);
	for (int i = 0; i < 2; ++i)
	{
		SoftBodyCreationSettings sb(shared, RVec3(1, 2, 1234.56789 + i), Quat::sRotation(Vec3::sAxisZ(), 0.1f), ObjectLayer(1 + i));
		sb.mUserData = 77 + i;
		sb.mCollisionGroup = CollisionGroup(filter, 5, i);
		sb.mNumIterations = 9;
		sb.mLinearDamping = 0.2f;
		sb.mMaxLinearVelocity = 100.0f;
		sb.mRestitution = 0.3f;
		sb.mFriction = 0.6f;
		sb.mPressure = 10.0f;
		sb.mGravityFactor = 0.5f;
		sb.mVertexRadius = 0.01f;
		sb.mUpdatePosition = false;
		sb.mMakeRotationIdentity = false;
		sb.mAllowSleeping = false;
		sb.mFacesDoubleSided = true;
		scene->AddSoftBody(sb);
	}
	return scene;
}

static void sBody(BodyCreationSettings &b, int i, const GroupFilter *inFilter)
{
	b.mPosition = RVec3(0.5 * i, 2.0 + i, 1234.56789 + i);
	b.mRotation = Quat::sRotation(Vec3(0, 1, 1).Normalized(), 0.1f * i);
	b.mLinearVelocity = Vec3(1, 2, 3);
	b.mAngularVelocity = Vec3(-0.1f, 0.2f, 0.3f);
	b.mUserData = 1000 + i;
	b.mCollisionGroup = CollisionGroup(inFilter, 3, i % 3);
	b.mObjectLayer = 1;
	b.mMotionType = EMotionType(i % 3);
	b.mAllowedDOFs = i == 1? EAllowedDOFs::Plane2D : EAllowedDOFs::All;
	b.mAllowDynamicOrKinematic = i % 2 == 1;
	b.mIsSensor = i == 2;
	b.mCollideKinematicVsNonDynamic = i == 3;
	b.mUseManifoldReduction = i != 4;
	b.mApplyGyroscopicForce = i == 5;
	b.mMotionQuality = i % 2 == 0? EMotionQuality::LinearCast : EMotionQuality::Discrete;
	b.mEnhancedInternalEdgeRemoval = i == 6;
	b.mAllowSleeping = i != 7;
	b.mFriction = 0.3f + 0.01f * i;
	b.mRestitution = 0.1f;
	b.mLinearDamping = 0.07f;
	b.mAngularDamping = 0.08f;
	b.mMaxLinearVelocity = 200.0f;
	b.mMaxAngularVelocity = 30.0f;
	b.mGravityFactor = 0.9f;
	b.mNumVelocityStepsOverride = 2;
	b.mNumPositionStepsOverride = 3;
	b.mOverrideMassProperties = i % 3 == 0? EOverrideMassProperties::MassAndInertiaProvided : EOverrideMassProperties::CalculateMassAndInertia;
	b.mInertiaMultiplier = 1.5f;
	b.mMassPropertiesOverride.mMass = 5.0f;
	b.mMassPropertiesOverride.mInertia = Mat44::sScale(Vec3(1, 2, 3));
}

// Bodies with every shape that a body can be created with, and a constraint between two of them.
static Ref<PhysicsScene> sBodiesScene()
{
	Ref<GroupFilterTable> filter = new GroupFilterTable(3);
	filter->DisableCollision(0, 1);
	Ref<StaticCompoundShapeSettings> shapes = sShapes();
	Ref<PhysicsScene> scene = new PhysicsScene();
	int i = 0;
	for (const CompoundShapeSettings::SubShapeSettings &s : shapes->mSubShapes)
	{
		// Built meshes and height fields cannot be turned back into settings by luna, built hulls do not keep their point order
		if (s.mShape->GetRTTI() == JPH_RTTI(MeshShapeSettings) || s.mShape->GetRTTI() == JPH_RTTI(HeightFieldShapeSettings) || s.mShape->GetRTTI() == JPH_RTTI(ConvexHullShapeSettings))
		{
			++i;
			continue;
		}
		BodyCreationSettings b;
		b.SetShapeSettings(s.mShape);
		sBody(b, i, filter);
		if (s.mShape->GetRTTI() == JPH_RTTI(PlaneShapeSettings))
			b.mMotionType = EMotionType::Static; // a plane has no volume
		scene->AddBody(b);
		++i;
	}
	Ref<StaticCompoundShapeSettings> compound = new StaticCompoundShapeSettings();
	// Children of equal mass keep the center of mass and so the rebuilt child positions exact
	compound->AddShape(Vec3(1, 0, 0), Quat::sIdentity(), new BoxShapeSettings(Vec3(0.5f, 0.25f, 0.125f)));
	compound->AddShape(Vec3(-1, 0.25f, 0), Quat::sRotation(Vec3::sAxisZ(), 0.5f), new BoxShapeSettings(Vec3(0.5f, 0.25f, 0.125f)), 9);
	BodyCreationSettings b;
	b.SetShapeSettings(compound);
	sBody(b, i, filter);
	scene->AddBody(b);
	HingeConstraintSettings *hinge = new HingeConstraintSettings();
	hinge->mPoint1 = hinge->mPoint2 = RVec3(0.25, 1.5, 1234.5);
	sCommon(*hinge, 1);
	scene->AddConstraint(hinge, 1, 2);
	return scene;
}

// A three part ragdoll with two kinds of constraints and an additional constraint.
static Ref<RagdollSettings> sRagdoll()
{
	Ref<Skeleton> skeleton = new Skeleton();
	skeleton->AddJoint("Root");
	skeleton->AddJoint("Arm", 0);
	skeleton->AddJoint("Hand", "Arm");
	Ref<RagdollSettings> ragdoll = new RagdollSettings();
	ragdoll->mSkeleton = skeleton;
	Ref<GroupFilterTable> filter = new GroupFilterTable(3);
	filter->DisableCollision(0, 1);
	filter->DisableCollision(1, 2);
	ragdoll->mParts.resize(3);
	for (int i = 0; i < 3; ++i)
	{
		RagdollSettings::Part &p = ragdoll->mParts[i];
		p.SetShapeSettings(new CapsuleShapeSettings(0.2f + 0.1f * i, 0.1f));
		sBody(p, i, filter);
		p.mMotionType = EMotionType::Dynamic;
	}
	SwingTwistConstraintSettings *st = new SwingTwistConstraintSettings();
	st->mPosition1 = st->mPosition2 = RVec3(0, 1.5, 0);
	st->mTwistMinAngle = -0.5f;
	st->mTwistMaxAngle = 0.5f;
	st->mSwingMotorSettings = sMotor(1);
	ragdoll->mParts[1].mToParent = st;
	HingeConstraintSettings *hinge = new HingeConstraintSettings();
	hinge->mPoint1 = hinge->mPoint2 = RVec3(0.5, 1.5, 0);
	hinge->mLimitsMin = -1.0f;
	ragdoll->mParts[2].mToParent = hinge;
	DistanceConstraintSettings *distance = new DistanceConstraintSettings();
	distance->mPoint1 = RVec3(0, 1, 0);
	distance->mPoint2 = RVec3(1, 1, 0);
	ragdoll->mAdditionalConstraints.push_back(RagdollSettings::AdditionalConstraint(0, 2, distance));
	return ragdoll;
}

static WheelSettings &sWheel(WheelSettings &w, int i)
{
	w.mSuspensionForcePoint = Vec3(0.1f * i, 0.2f, 0.3f);
	w.mPosition = Vec3(i % 2? 1.0f : -1.0f, 0, i < 2? 1.5f : -1.5f);
	w.mSuspensionDirection = Vec3(0, -1, 0.1f).Normalized();
	w.mSteeringAxis = Vec3(0, 1, 0.1f).Normalized();
	w.mWheelForward = Vec3(0, 0, 1);
	w.mWheelUp = Vec3(0, 1, 0);
	w.mSuspensionMinLength = 0.2f;
	w.mSuspensionMaxLength = 0.6f;
	w.mSuspensionPreloadLength = 0.05f;
	w.mSuspensionSpring = SpringSettings(ESpringMode::StiffnessAndDamping, 1.25f + i, 0.75f);
	w.mRadius = 0.35f;
	w.mWidth = 0.2f;
	w.mEnableSuspensionForcePoint = i == 1;
	return w;
}

static void sPowerTrain(VehicleEngineSettings &e, VehicleTransmissionSettings &t)
{
	e.mMaxTorque = 600.0f;
	e.mMinRPM = 900.0f;
	e.mMaxRPM = 7000.0f;
	e.mNormalizedTorque.Clear();
	e.mNormalizedTorque.AddPoint(0.0f, 0.75f);
	e.mNormalizedTorque.AddPoint(0.5f, 1.0f);
	e.mNormalizedTorque.AddPoint(1.0f, 0.5f);
	e.mInertia = 0.6f;
	e.mAngularDamping = 0.3f;
	t.mMode = ETransmissionMode::Manual;
	t.mGearRatios = { 3.0f, 2.0f, 1.5f, 1.0f };
	t.mReverseGearRatios = { -3.5f };
	t.mSwitchTime = 0.4f;
	t.mClutchReleaseTime = 0.25f;
	t.mSwitchLatency = 0.6f;
	t.mShiftUpRPM = 5000.0f;
	t.mShiftDownRPM = 2500.0f;
	t.mClutchStrength = 12.0f;
}

static void sVehicleCommon(VehicleConstraintSettings &v)
{
	sCommon(v, 2);
	v.mUp = Vec3(0, 1, 0);
	v.mForward = Vec3(0, 0, 1);
	v.mMaxPitchRollAngle = 1.25f;
	v.mAntiRollBars.resize(1);
	v.mAntiRollBars[0].mLeftWheel = 0;
	v.mAntiRollBars[0].mRightWheel = 1;
	v.mAntiRollBars[0].mStiffness = 500.0f;
}

static Ref<VehicleConstraintSettings> sWheeled(bool inMotorcycle)
{
	Ref<VehicleConstraintSettings> v = new VehicleConstraintSettings();
	sVehicleCommon(*v);
	for (int i = 0; i < 2; ++i)
	{
		WheelSettingsWV *w = new WheelSettingsWV();
		sWheel(*w, i);
		w->mInertia = 0.9f;
		w->mAngularDamping = 0.15f;
		w->mMaxSteerAngle = 0.5f;
		w->mLongitudinalFriction.Clear();
		w->mLongitudinalFriction.AddPoint(0, 0);
		w->mLongitudinalFriction.AddPoint(0.1f, 1.1f);
		w->mLateralFriction.Clear();
		w->mLateralFriction.AddPoint(0, 0);
		w->mLateralFriction.AddPoint(5.0f, 0.9f + 0.1f * i);
		w->mMaxBrakeTorque = 1600.0f;
		w->mMaxHandBrakeTorque = 3200.0f;
		v->mWheels.push_back(w);
	}
	WheelSettings *plain = new WheelSettings();
	v->mWheels.push_back(&sWheel(*plain, 2));
	WheeledVehicleControllerSettings *c = inMotorcycle? new MotorcycleControllerSettings() : new WheeledVehicleControllerSettings();
	sPowerTrain(c->mEngine, c->mTransmission);
	c->mDifferentials.resize(1);
	c->mDifferentials[0].mLeftWheel = 0;
	c->mDifferentials[0].mRightWheel = inMotorcycle? -1 : 1;
	c->mDifferentials[0].mDifferentialRatio = 3.5f;
	c->mDifferentials[0].mLeftRightSplit = 0.4f;
	c->mDifferentials[0].mLimitedSlipRatio = 1.3f;
	c->mDifferentials[0].mEngineTorqueRatio = 0.9f;
	c->mDifferentialLimitedSlipRatio = 1.5f;
	if (inMotorcycle)
	{
		MotorcycleControllerSettings *m = static_cast<MotorcycleControllerSettings *>(c);
		m->mMaxLeanAngle = 0.8f;
		m->mLeanSpringConstant = 4000.0f;
		m->mLeanSpringDamping = 900.0f;
		m->mLeanSpringIntegrationCoefficient = 0.1f;
		m->mLeanSpringIntegrationCoefficientDecay = 3.0f;
		m->mLeanSmoothingFactor = 0.75f;
	}
	v->mController = c;
	return v;
}

static Ref<VehicleConstraintSettings> sTracked()
{
	Ref<VehicleConstraintSettings> v = new VehicleConstraintSettings();
	sVehicleCommon(*v);
	for (int i = 0; i < 4; ++i)
	{
		WheelSettingsTV *w = new WheelSettingsTV();
		sWheel(*w, i);
		w->mLongitudinalFriction = 3.0f + i;
		w->mLateralFriction = 1.5f;
		v->mWheels.push_back(w);
	}
	TrackedVehicleControllerSettings *c = new TrackedVehicleControllerSettings();
	sPowerTrain(c->mEngine, c->mTransmission);
	for (int t = 0; t < 2; ++t)
	{
		c->mTracks[t].mDrivenWheel = t;
		c->mTracks[t].mWheels = { uint(t), uint(t + 2) };
		c->mTracks[t].mInertia = 11.0f;
		c->mTracks[t].mAngularDamping = 0.6f;
		c->mTracks[t].mMaxBrakeTorque = 14000.0f;
		c->mTracks[t].mDifferentialRatio = 5.5f;
	}
	v->mController = c;
	return v;
}

static Ref<SkeletalAnimation> sAnimation()
{
	Ref<SkeletalAnimation> a = new SkeletalAnimation();
	a->SetIsLooping(false);
	for (int j = 0; j < 2; ++j)
	{
		SkeletalAnimation::AnimatedJoint joint;
		joint.mJointName = j == 0? "Root" : "Arm";
		for (int k = 0; k < 3; ++k)
		{
			SkeletalAnimation::Keyframe key;
			key.mTime = 0.5f * k;
			key.mRotation = Quat::sRotation(Vec3::sAxisY(), 0.2f * k + j);
			key.mTranslation = Vec3(0.1f * k, j, 0);
			joint.mKeyframes.push_back(key);
		}
		a->GetAnimatedJoints().push_back(joint);
	}
	return a;
}

// Hair settings with a value in every streamed attribute (nothing computed by Init).
static Ref<HairSettings> sHair()
{
	Ref<HairSettings> h = new HairSettings;
	for (int i = 0; i < 4; ++i)
		h->mSimVertices.push_back(HairSettings::SVertex(Float3(0.1f * i, 1.0f - 0.25f * i, 0.5f), i == 0? 0.0f : 1.0f + i));
	h->mSimStrands.push_back(HairSettings::SStrand(0, 2, 0));
	h->mSimStrands.push_back(HairSettings::SStrand(2, 4, 1));
	for (int i = 0; i < 3; ++i)
	{
		HairSettings::RVertex v;
		v.mPosition = Float3(0.2f * i, 0.3f, -0.1f * i);
		v.mInfluences[0].mVertexIndex = i;
		v.mInfluences[0].mRelativePosition = JPH_float3(0.01f * i, 0.02f, 0.03f);
		v.mInfluences[0].mWeight = 0.75f;
		v.mInfluences[1].mVertexIndex = i + 1;
		v.mInfluences[1].mWeight = 0.25f;
		h->mRenderVertices.push_back(v);
	}
	h->mRenderStrands.push_back(HairSettings::RStrand(0, 3));
	h->mScalpVertices = { Float3(0, 0, 0), Float3(1, 0, 0), Float3(0, 0, 1), Float3(1, 0.5f, 1) };
	h->mScalpTriangles = { IndexedTriangleNoMaterial(0, 2, 1), IndexedTriangleNoMaterial(1, 2, 3) };
	h->mScalpInverseBindPose = { Mat44::sIdentity(), Mat44::sTranslation(Vec3(1, 2, 3)) * Mat44::sRotationY(0.5f) };
	for (int i = 0; i < 8; ++i)
	{
		HairSettings::SkinWeight w;
		w.mJointIdx = i % 2;
		w.mWeight = i % 2 == 0? 0.625f : 0.375f;
		h->mScalpSkinWeights.push_back(w);
	}
	h->mScalpNumSkinWeightsPerVertex = 2;
	h->mNumIterationsPerSecond = 240;
	h->mMaxDeltaTime = 0.05f;
	h->mGridSize = UVec4(16, 8, 4, 0);
	h->mSimulationBoundsPadding = Vec3(0.2f, 0.3f, 0.4f);
	h->mInitialGravity = Vec3(0, -9.5f, 0.5f);
	h->mMaterials.resize(2);
	HairSettings::Material &m = h->mMaterials[1];
	m.mEnableCollision = false;
	m.mEnableLRA = false;
	m.mLinearDamping = 1.5f;
	m.mAngularDamping = 2.5f;
	m.mMaxLinearVelocity = 11.0f;
	m.mMaxAngularVelocity = 51.0f;
	m.mGravityFactor = HairSettings::Gradient(0.2f, 0.9f, 0.1f, 0.7f);
	m.mFriction = 0.3f;
	m.mBendCompliance = 2.0e-7f;
	m.mBendComplianceMultiplier = Float4(1.0f, 50.0f, 60.0f, 2.0f);
	m.mStretchCompliance = 3.0e-8f;
	m.mInertiaMultiplier = 12.0f;
	m.mHairRadius = HairSettings::Gradient(0.002f, 0.001f);
	m.mWorldTransformInfluence = HairSettings::Gradient(0.1f, 0.9f);
	m.mGridVelocityFactor = HairSettings::Gradient(0.04f, 0.02f);
	m.mGridDensityForceFactor = 0.5f;
	m.mGlobalPose = HairSettings::Gradient(0.02f, 0.001f, 0.1f, 0.4f);
	m.mSkinGlobalPose = HairSettings::Gradient(0.9f, 0.1f, 0.05f, 0.2f);
	m.mSimulationStrandsFraction = 0.25f;
	m.mGravityPreloadFactor = 0.5f;
	return h;
}

// A body made from a built mesh shape (no shape settings), as a body gives its settings back.
static BodyCreationSettings *sBuiltShapeBody()
{
	TriangleList triangles = { Triangle(Float3(0, 0, 0), Float3(0, 0, 1), Float3(1, 0, 0)) };
	MeshShapeSettings mesh(triangles);
	BodyCreationSettings *b = new BodyCreationSettings;
	b->SetShape(mesh.Create().Get());
	return b;
}

static int sRewriteBody(const char *inIn, const char *inOut)
{
	BodyCreationSettings *object = nullptr;
	if (!ObjectStreamIn::sReadObject(inIn, object))
	{
		fprintf(stderr, "failed to read %s\n", inIn);
		return 1;
	}
	return ObjectStreamOut::sWriteObject(inOut, strstr(inOut, ".bof") != nullptr? ObjectStream::EStreamType::Binary : ObjectStream::EStreamType::Text, *object)? 0 : 1;
}

template <class T>
static int sRewrite(const char *inIn, const char *inOut)
{
	Ref<T> object;
	if (!ObjectStreamIn::sReadObject(inIn, object))
	{
		fprintf(stderr, "failed to read %s\n", inIn);
		return 1;
	}
	if (!ObjectStreamOut::sWriteObject(inOut, strstr(inOut, ".bof") != nullptr? ObjectStream::EStreamType::Binary : ObjectStream::EStreamType::Text, *object))
		return 1;
	return 0;
}

int main(int argc, char **argv)
{
	RegisterDefaultAllocator();
	Factory::sInstance = new Factory();
	RegisterTypes();
	RegisterHair();
	Factory::sInstance->Register(JPH_RTTI(TestSerializable));
	sMat1 = new PhysicsMaterialSimple("Mat1", Color(10, 20, 30, 40));
	sMat2 = new PhysicsMaterialSimple("Mat \"two\"\n\tescaped \\", Color(250, 0, 5, 255));

	if (argc == 3 && strcmp(argv[1], "write") == 0)
	{
		const char *dir = argv[2];
		sWrite(dir, "test_serializable", *CreateTestObject());
		sWrite(dir, "shapes", *sShapes());
		sWrite(dir, "settings_scene", *sSettingsScene());
		sWrite(dir, "bodies_scene", *sBodiesScene());
		sWrite(dir, "ragdoll", *sRagdoll());
		sWrite(dir, "wheeled_vehicle", *sWheeled(false));
		sWrite(dir, "motorcycle", *sWheeled(true));
		sWrite(dir, "tracked_vehicle", *sTracked());
		sWrite(dir, "animation", *sAnimation());
		sWrite(dir, "hair_settings", *sHair());
		sWrite(dir, "built_shape_body", *sBuiltShapeBody());
		return 0;
	}
	if (argc == 5 && strcmp(argv[1], "rewrite") == 0)
	{
		String kind = argv[2];
		if (kind == "test_serializable") return sRewrite<TestSerializable>(argv[3], argv[4]);
		if (kind == "shapes") return sRewrite<ShapeSettings>(argv[3], argv[4]);
		if (kind == "settings_scene" || kind == "bodies_scene") return sRewrite<PhysicsScene>(argv[3], argv[4]);
		if (kind == "ragdoll" || kind == "human") return sRewrite<RagdollSettings>(argv[3], argv[4]);
		if (kind == "wheeled_vehicle" || kind == "motorcycle" || kind == "tracked_vehicle") return sRewrite<ConstraintSettings>(argv[3], argv[4]);
		if (kind == "animation") return sRewrite<SkeletalAnimation>(argv[3], argv[4]);
		if (kind == "hair_settings") return sRewrite<HairSettings>(argv[3], argv[4]);
		if (kind == "built_shape_body") return sRewriteBody(argv[3], argv[4]);
		fprintf(stderr, "unknown kind %s\n", argv[2]);
		return 1;
	}
	fprintf(stderr, "usage: osprobe write <dir> | rewrite <kind> <in> <out>\n");
	return 1;
}
